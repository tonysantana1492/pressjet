"""Combine five independent Chrome launches, 50 observations per operation."""
import json
import statistics
from pathlib import Path

out = Path('results/edit')
trials = [json.loads((out/f'data-{i}.json').read_text()) for i in range(1,6)]
stats = {}
for mode in trials[0]:
    pair = {}
    for engine in ('pressjet','pdflib'):
        times = sorted(t for job in trials for t in job[mode][engine])
        assert len(times) == 250
        pair[engine] = dict(p50_ms=round(statistics.median(times),4),p95_ms=round(times[237],4))
        if mode != 'read':
            pair[engine]['bytes'] = (out/f'{engine}-{mode}.pdf').stat().st_size
    stats[mode] = pair
    print(mode, pair)
(out/'summary.json').write_text(json.dumps(stats,indent=2)+'\n')
