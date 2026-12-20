"""Time 500 distinct one-page invoices, then check every response outside the timer.

Start the server as described in bench.py. Set PRESSJET_API_KEY in the environment.
"""
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
import os
from statistics import median
from time import perf_counter

from bench import Engine, page_count


def measure(clients):
    engine = Engine("pressjet", "http://127.0.0.1:18100", os.environ["PRESSJET_API_KEY"], None)
    with ThreadPoolExecutor(clients) as pool:
        start = perf_counter()
        responses = list(pool.map(lambda _: engine.send(1), range(500)))
        seconds = perf_counter() - start

    documents = set()
    for status, pdf, _ in responses:
        if status != 200 or not pdf.startswith(b"%PDF-") or page_count(pdf) != 1:
            raise ValueError(f"Expected a single-page PDF, HTTP status {status}")
        documents.add(sha256(pdf).digest())
    if len(documents) != 500:
        raise ValueError(f"Only {len(documents)} distinct PDFs")
    samples = [ms for _, _, ms in responses]
    return {
        "clients": clients,
        "unique_pdfs": len(documents),
        "seconds": seconds,
        "pdfs_s": len(documents) / seconds,
        "p50_ms": median(samples),
        "p95_ms": sorted(samples)[474],
        "samples_ms": [round(ms, 3) for ms in samples],
    }


if __name__ == "__main__":
    for count in (1, 8):
        print(json.dumps(measure(count)), flush=True)
