import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { test } from "node:test";
import { traceCompilation } from "./v8-trace.mjs";

function session(events, dataLossOccurred = false) {
  const client = new EventEmitter();
  client.send = async command => {
    if (command !== "Tracing.end") return;
    for (const event of events) client.emit("Tracing.dataCollected", {value:[event]});
    client.emit("Tracing.tracingComplete", {dataLossOccurred});
  };
  return client;
}

const body = {name:"wasm.CompileBaseline", ph:"X", args:{bodySize:42}, dur:2500, tdur:1000};
test("counts baseline bodies separately from enclosing lazy compilation", async () => {
  const client = session([{name:"wasm.TopTierCompilation", ph:"X", tdur:750}, body, {...body, args:{bodySize:10}},
    {name:"wasm.CompileLazy", ph:"X", dur:6000}, {...body, ph:"B"}]);
  const finish = await traceCompilation(client);
  assert.deepEqual(await finish(), {lazy:1, baseline:2, bodyBytes:52,
    largestBody:42, baselineMs:5, lazyMs:6, baselineThreadMs:2, topTier:1, topTierThreadMs:0.75});
  assert.equal(client.listenerCount("Tracing.dataCollected"), 0);
});
test("rejects incomplete or incompatible traces", async () => {
  for (const client of [session([]), session([body], true), session([{...body,args:{}}])]) {
    const finish = await traceCompilation(client);
    await assert.rejects(finish(), /Incomplete/);
  }
});
