"""Report release gates for one main commit using only public GitHub GET requests."""

import argparse
import json
import re
import sys
from urllib.parse import urlencode
from urllib.request import urlopen

API = "https://api.github.com/repos/mkusaka/remelt/actions"
GATES = {
    "ci": {"rust"},
    "verification": {"fuzz", "kani", "mutation", "verus", "compatibility / compatibility"},
    "drift": {"inventory"},
    "llvm": {f"Native Clang and LLVM {v}" for v in (18, 19, 20)},
    "portability": {
        f"Native tests on {target}"
        for target in ("aarch64-unknown-linux-gnu", "aarch64-apple-darwin", "x86_64-pc-windows-msvc")
    },
    "isolation": {"isolation"},
    "candidate": {"candidate"},
    "dispatcher": {"dispatcher"},
}
CANDIDATE_STEPS = (
    "Check sources and independently reproduce the archive",
    "Sign build provenance for the exact archive",
    "Verify signed provenance against this commit",
    "Retain candidate files",
)


def get(url):
    with urlopen(url, timeout=30) as response:
        return json.load(response)


def pages(path, key, **params):
    seen = set()
    total = None
    for page in range(1, 11):
        query = urlencode(dict(params, page=page, per_page=100))
        result = get(f"{API}/{path}?{query}")
        if total is None:
            total = result["total_count"]
        elif total != result["total_count"]:
            raise ValueError(f"{key} count changed during pagination")
        rows = result[key]
        if len(rows) != min(100, total - (page - 1) * 100):
            raise ValueError(f"incomplete or inconsistent {key} page")
        for row in rows:
            if row["id"] in seen:
                raise ValueError(f"duplicate {key} ID during pagination")
            seen.add(row["id"])
            yield row
        if page * 100 >= total:
            return
    raise ValueError("too many results to check reliably")


def passed(item):
    return item["status"] == "completed" and item["conclusion"] == "success"


def check_run(sha, gate, run, jobs):
    if not passed(run):
        return [run["conclusion"] or run["status"]]
    rows = list(jobs(run["id"]))
    missing = GATES[gate].copy()
    errors = []
    for job in rows:
        name = job["name"]
        if job["head_sha"] != sha or job["run_id"] != run["id"] or not passed(job):
            errors.append(f"{name} did not pass on this revision")
            continue
        missing.discard(name)
        if gate == "candidate" and name == "candidate":
            steps = [step for step in job["steps"] if step["name"] in CANDIDATE_STEPS]
            if tuple(step["name"] for step in steps) != CANDIDATE_STEPS:
                errors.append("candidate steps missing, duplicated or out of order")
            errors.extend(f"unsuccessful step: {step['name']}" for step in steps if not passed(step))
    return errors + [f"missing job: {name}" for name in sorted(missing)]


def evaluate(sha, runs, jobs):
    results = {}
    for gate in GATES:
        matching = [
            r for r in runs
            if r["head_sha"] == sha and r["head_branch"] == "main"
            and r["path"] == f".github/workflows/{gate}.yml"
            and r["event"] in {"push", "workflow_dispatch", "schedule"}
        ]
        errors = []
        ids = []
        # A cancellation can only be superseded by a newer run for this
        # exact workflow and commit. An independent failed run still counts.
        for run in sorted(matching, key=lambda r: r["id"], reverse=True):
            if run["conclusion"] == "cancelled" and ids:
                continue
            ids.append(run["id"])
            for reason in check_run(sha, gate, run, jobs):
                errors.append(f'{run["id"]} {reason}')
        results[gate] = (ids, errors if ids else ["no matching run"])
    return results


def candidate_digest(sha, run_id):
    items = [a for a in pages(f"runs/{run_id}/artifacts", "artifacts")
             if a["name"] == f"remelt-linux-x86_64-{sha}"]
    if len(items) != 1:
        raise ValueError("missing or ambiguous candidate artifact")
    item = items[0]
    if item["expired"] is not False or item["size_in_bytes"] <= 0:
        raise ValueError("candidate artifact is empty or expired")
    if not re.fullmatch(r"sha256:[0-9a-f]{64}", item["digest"]):
        raise ValueError("invalid artifact digest")
    return item["digest"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("sha", help="full 40-character Git commit ID")
    sha = parser.parse_args().sha.lower()
    if not re.fullmatch("[a-f0-9]{40}", sha):
        parser.error("expected a full Git SHA")

    def jobs(run_id):
        return pages(f"runs/{int(run_id)}/jobs", "jobs", filter="latest")

    print(f"mkusaka/remelt main {sha}")
    try:
        runs = list(pages("runs", "workflow_runs", head_sha=sha, branch="main"))
        results = evaluate(sha, runs, jobs)
        ids, errors = results["candidate"]
        if not errors:
            try:
                print("Candidate ZIP digest", candidate_digest(sha, ids[0]))
            except ValueError as exc:
                errors.append(str(exc))
    except (OSError, ValueError, KeyError, TypeError) as exc:
        print(f"Evidence incomplete: {exc}", file=sys.stderr)
        return 2
    pending = []
    for gate, (ids, errors) in results.items():
        if errors:
            pending.append(gate)
            print(f"BLOCKED {gate}: {', '.join(errors)}")
        else:
            print(f"PASS {gate}: {', '.join(map(str, ids))}")
    print("Remaining gates:", ", ".join(pending) or "none")
    return int(bool(pending))


if __name__ == "__main__":
    sys.exit(main())
