// The same page hosts both production builds. Alternate first renderer to
// reduce drift. Keep byte comparisons outside the measured intervals.
export async function warmPair(page, cases, reps) {
  await page.evaluate(() => {
    const frame = document.createElement("iframe");
    frame.src = location.pathname === "/http/" ? "/" : "/http/";
    document.body.append(frame);
  });
  await page.frameLocator("iframe").locator("button").waitFor();
  return page.evaluate(async ({ cases, reps }) => {
    const hosts = [window, document.querySelector("iframe").contentWindow];
    if (location.pathname === "/http/") hosts.reverse();
    const summary = {};
    for (const name of cases) {
      const times = [[], []];
      for (let pair = -10; pair < reps; pair++) {
        for (const i of pair % 2 ? [1, 0] : [0, 1]) {
          const { ms } = await hosts[i].run("pressjet", name);
          if (pair >= 0) times[i].push(ms);
        }
        const [a,b] = hosts.map(host => host.lastPdf);
        if (a.length !== b.length || !a.every((v,i) => v === b[i])) {
          throw new Error("PDF mismatch in " + name + " pair " + pair);
        }
      }
      summary[name] = times.map(values => {
        const sorted = [...values].sort((a,b) => a - b);
        const mid = Math.floor(reps / 2);
        const median = reps % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
        return {median, p95: sorted[Math.ceil(.95 * reps) - 1], values};
      });
    }
    return summary;
  }, { cases, reps });
}
