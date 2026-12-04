#!/usr/bin/env python3
"""Exercise a monthly plan across workspaces, idempotent retries and concurrent sends."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import runpy
import tempfile

METERING = runpy.run_path(str(Path(__file__).with_name("check-cloud-metering.py")))
TEAM = METERING["TEAM"]
CLOUD = TEAM["CLOUD"]
call, process = TEAM["call"], TEAM["process"]


def run(binary, database, out):
    env, owner, other, _, grants = TEAM["fixture"](out, database)
    for grant in grants.values():
        grant["organization"] = grants["first"]["project"]
    env["PRESSJET_SIGNING_PROJECTS"] = json.dumps(grants)
    plans = out / "plans.json"
    plans.write_text(json.dumps({
        "plans": {"starter": {"monthlyDocuments": 3}},
        "organizations": {grants["first"]["project"]: "starter"},
    }))
    env["PRESSJET_CLOUD_PLANS_FILE"] = str(plans)
    with process(binary, "serve", env, out) as url:
        assert call(url, owner, "GET", "/cloud/v1/organization")["plan"]["remainingDocuments"] == 3
        documents = METERING["contents"](url, owner, 2)
        different = METERING["contents"](url, other, 2)

        def send(item):
            key, body = item
            try:
                return CLOUD["send"](url, key, TEAM["ENVELOPES"], body, "quota-concurrent")
            except AssertionError as error:
                return error

        with ThreadPoolExecutor(max_workers=2) as pool:
            results = list(pool.map(send, ((owner, documents), (other, different))))
        assert sum(isinstance(result, dict) for result in results) == 1, results
        rejected = next(result for result in results if isinstance(result, AssertionError))
        assert rejected.args[0][1] == 422 and b"usage_limit_reached" in rejected.args[0][2]
        winner, original = (owner, documents) if isinstance(results[0], dict) else (other, different)
        assert send((winner, original)) in results
        summary = call(url, owner, "GET", "/cloud/v1/organization")["plan"]
        assert summary["documentsSent"] == 2 and summary["remainingDocuments"] == 1 and summary["resetsAt"]
        one_document = dict(documents, documents=documents["documents"][:1])
        CLOUD["send"](url, owner, TEAM["ENVELOPES"], one_document, "quota-last")
        CLOUD["send"](url, owner, TEAM["ENVELOPES"], one_document, "quota-over", status=422)
        assert call(url, owner, "GET", "/cloud/v1/organization")["plan"]["remainingDocuments"] == 0
        assert len(call(url, owner, "GET", METERING["USAGE"])["entries"]) == 2
    print("Verified organization-wide monthly document limits, concurrent sends and idempotent retries.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-plans-") as out:
        run(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], Path(out))
