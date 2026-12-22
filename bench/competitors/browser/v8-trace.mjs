// Chrome tracing is diagnostic only. Never include traced timings in release gates.
import { once } from "node:events";

export async function traceCompilation(session) {
  const counts = {lazy:0, baseline:0, bodyBytes:0, largestBody:0, baselineMs:0, lazyMs:0, baselineThreadMs:0, topTier:0, topTierThreadMs:0};
  let invalid = false;
  function collect({value}) {
    for (const event of value) {
      if (event.ph !== "X") continue;
      if (event.name === "wasm.TopTierCompilation") {
        counts.topTier++;
        if (!Number.isFinite(event.tdur)) invalid = true;
        else counts.topTierThreadMs += event.tdur / 1000;
      } else if (event.name === "wasm.CompileLazy") {
        counts.lazy++;
        counts.lazyMs += event.dur / 1000;
      } else if (event.name === "wasm.CompileBaseline") {
        counts.baseline++;
        counts.baselineMs += event.dur / 1000;
        const size = event.args?.bodySize;
        if (!Number.isFinite(size) || !Number.isFinite(event.tdur)) {
          invalid = true;
          continue;
        }
        counts.baselineThreadMs += event.tdur / 1000;
        counts.bodyBytes += size;
        counts.largestBody = Math.max(counts.largestBody, size);
      }
    }
  }
  session.on("Tracing.dataCollected", collect);
  await session.send("Tracing.start", {
    categories:"v8.wasm,disabled-by-default-v8.wasm,disabled-by-default-v8.wasm.detailed",
  });
  return async () => {
    const done = once(session, "Tracing.tracingComplete");
    await session.send("Tracing.end");
    const [result] = await done;
    session.off("Tracing.dataCollected", collect);
    if (invalid || result.dataLossOccurred || !counts.baseline) throw new Error("Incomplete V8 compilation trace");
    return counts;
  };
}
