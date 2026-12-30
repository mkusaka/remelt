"""Offline fixtures for the release evidence checker."""

import importlib.util
import unittest
from pathlib import Path
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("evidence", Path(__file__).with_name("release-evidence.py"))
ev = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ev)
SHA = "a" * 40
OK = dict(status="completed", conclusion="success")


class Evidence(unittest.TestCase):
    def setUp(self):
        self.runs = []
        self.jobs = {}
        for i, (gate, names) in enumerate(ev.GATES.items(), 1):
            self.runs.append(dict(OK, id=i, head_sha=SHA, head_branch="main",
                                  event="push", path=f".github/workflows/{gate}.yml"))
            self.jobs[i] = [dict(OK, name=name, head_sha=SHA, run_id=i,
                                 steps=[dict(OK, name=s) for s in ev.CANDIDATE_STEPS])
                            for name in names]

    def blocked(self):
        result = ev.evaluate(SHA, self.runs, self.jobs.__getitem__)
        return {gate for gate, (_, errors) in result.items() if errors}

    def test_complete(self):
        self.assertEqual(self.blocked(), set())

    def test_exact_commit_branch_and_event(self):
        self.runs[0]["head_sha"] = "b" * 40
        self.runs[1]["head_branch"] = "fork"
        self.runs[2]["event"] = "pull_request"
        self.assertEqual(self.blocked(), {"ci", "verification", "drift"})

    def test_cancelled_requires_newer_replacement(self):
        self.runs.append(dict(self.runs[0], id=0, conclusion="cancelled"))
        self.assertEqual(self.blocked(), set())
        self.runs[-1]["id"] = 100
        self.assertEqual(self.blocked(), {"ci"})
        self.runs[-1].update(id=0, conclusion="failure")
        self.assertEqual(self.blocked(), {"ci"})

    def test_skips_missing_jobs_and_wrong_revision(self):
        self.jobs[4].pop()
        self.jobs[5][0]["head_sha"] = "b" * 40
        self.jobs[2][0]["conclusion"] = "skipped"
        self.assertEqual(self.blocked(), {"llvm", "portability", "verification"})

    def test_attestation_step_and_pending(self):
        self.jobs[7][0]["steps"][0]["conclusion"] = "skipped"
        self.runs[0].update(status="queued", conclusion=None)
        self.assertEqual(self.blocked(), {"candidate", "ci"})

    def test_reproduction_must_run_before_promotion(self):
        steps = self.jobs[7][0]["steps"]
        name = "Check sources and independently reproduce the archive"
        self.jobs[7][0]["steps"] = [step for step in steps if step["name"] != name]
        self.assertEqual(self.blocked(), {"candidate"})

    def test_candidate_orders_reproduction_signing_verification_and_retention(self):
        job = self.jobs[7][0]
        names = [
            "Check sources and independently reproduce the archive",
            "Sign build provenance for the exact archive",
            "Verify signed provenance against this commit",
            "Retain candidate files",
        ]
        steps = [dict(OK, name=name) for name in names]
        job["steps"] = [dict(OK, name="Set up job"), *steps, dict(OK, name="Complete job")]
        self.assertEqual(self.blocked(), set())
        for i in range(1, len(steps)):
            with self.subTest(swap=i):
                job["steps"] = steps.copy()
                job["steps"][i - 1:i + 1] = reversed(steps[i - 1:i + 1])
                self.assertEqual(self.blocked(), {"candidate"})

    def test_duplicate_candidate_step_cannot_mask_failure(self):
        steps = self.jobs[7][0]["steps"]
        steps.insert(2, dict(steps[2], conclusion="failure"))
        self.assertEqual(self.blocked(), {"candidate"})

    def test_dispatcher_is_a_required_separate_job(self):
        self.jobs[8].clear()
        self.assertEqual(self.blocked(), {"dispatcher"})

    def test_retained_artifact(self):
        item = dict(name=f"remelt-linux-x86_64-{SHA}", size_in_bytes=900,
                    expired=False, digest="sha256:" + "f" * 64)
        with patch.object(ev, "pages", return_value=[item]):
            self.assertEqual(ev.candidate_digest(SHA, 7), item["digest"])
        for rows in ([], [item, item], [dict(item, expired=True)],
                     [dict(item, size_in_bytes=0)], [dict(item, digest="missing")],
                     [dict(item, name="different")]):
            with self.subTest(rows=rows), patch.object(ev, "pages", return_value=rows):
                with self.assertRaises(ValueError):
                    ev.candidate_digest(SHA, 7)

    def test_incomplete_artifact_listing_cannot_establish_uniqueness(self):
        item = dict(name=f"remelt-linux-x86_64-{SHA}", size_in_bytes=900,
                    expired=False, digest="sha256:" + "f" * 64)
        with patch.object(ev, "get", return_value=dict(total_count=2, artifacts=[item])):
            with self.assertRaisesRegex(ValueError, "incomplete"):
                ev.candidate_digest(SHA, 7)

    def test_changing_run_count_during_pagination(self):
        pages = [dict(total_count=101, workflow_runs=[dict(id=i) for i in range(100)]),
                 dict(total_count=100, workflow_runs=[])]
        with patch.object(ev, "get", side_effect=pages):
            with self.assertRaisesRegex(ValueError, "changed"):
                list(ev.pages("runs", "workflow_runs"))

    def test_duplicate_page_entry_cannot_mask_an_omitted_run(self):
        runs = [dict(id=i) for i in range(100)]
        pages = [dict(total_count=101, workflow_runs=runs),
                 dict(total_count=101, workflow_runs=[runs[-1]])]
        with patch.object(ev, "get", side_effect=pages):
            with self.assertRaisesRegex(ValueError, "duplicate"):
                list(ev.pages("runs", "workflow_runs"))

    def test_pagination(self):
        jobs = [dict(id=i) for i in range(101)]
        pages = [dict(total_count=101, jobs=jobs[:100]), dict(total_count=101, jobs=jobs[100:])]
        with patch.object(ev, "get", side_effect=pages):
            self.assertEqual(list(ev.pages("runs/1/jobs", "jobs")), jobs)


if __name__ == "__main__":
    unittest.main()
