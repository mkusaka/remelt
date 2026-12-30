"""Exercise proof log accounting without invoking the verifiers."""
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
import runpy
import unittest


compare = runpy.run_path(str(Path(__file__).with_name("check-proof-results.py")))["compare"]
SUITES = [
    {"tool": "Verus 1", "source": "proofs/alpha.rs", "verified_obligations": 2},
    {"tool": "Verus 1", "source": "proofs/beta.py", "verified_obligations": 1},
    {"tool": "Kani 2", "properties": [{"name": "plain"}, {"name": "repeat", "runs": 2}]},
]
ALPHA = "Verifying alpha.rs\nverification results:: 2 verified, 0 errors\n"
BETA = "Verifying beta.rs\nverification results:: 1 verified, 0 errors\n"
PLAIN = "Checking harness proofs::plain...\n"
REPEAT = "Checking harness repeat...\n"
ONE = "Complete - 1 successfully verified harnesses, 0 failures, 1 total.\n"
TWO = "Complete - 2 successfully verified harnesses, 0 failures, 2 total.\n"


class ProofResults(unittest.TestCase):
    def test_verus_accepts_all_units_in_any_order(self):
        with redirect_stdout(StringIO()) as output:
            compare("verus", BETA + ALPHA, SUITES)
        self.assertIn("3 obligations in 2 units", output.getvalue())

    def test_verus_rejects_missing_or_duplicate_units(self):
        for log in [ALPHA, ALPHA + BETA + BETA, BETA + BETA]:
            with self.subTest(log=log), self.assertRaisesRegex(ValueError, "Verus units"):
                compare("verus", log, SUITES)

    def test_verus_checks_each_unit_even_when_total_matches(self):
        swapped = ALPHA.replace("2 verified", "1 verified") + BETA.replace("1 verified", "2 verified")
        for log in [swapped, ALPHA + BETA.replace("0 errors", "1 errors"),
                    ALPHA + BETA + "verification results:: 1 verified, 0 errors\n"]:
            with self.subTest(log=log), self.assertRaisesRegex(ValueError, "verification count"):
                compare("verus", log, SUITES)

    def test_verus_rejects_orphan_or_failed_results_alongside_success(self):
        for extra in [ALPHA.splitlines(True)[1], "verification results:: 0 verified, 1 errors\n"]:
            for log in [extra + ALPHA + BETA, ALPHA + extra + BETA]:
                with self.subTest(log=log), self.assertRaisesRegex(ValueError, "verification count"):
                    compare("verus", log, SUITES)

    def test_kani_rejects_extra_failed_or_truncated_summaries(self):
        for extra in ["Complete - 0 successfully verified harnesses, 1 failures, 1 total.\n",
                      "Complete - 1 successfully verified harnesses, ",
                      "Complete - 0 successfully verified harnesses, 0 failures, 0 total.\n"]:
            with self.subTest(extra=extra), self.assertRaisesRegex(ValueError, "Kani summaries"):
                compare("kani", PLAIN + REPEAT + TWO + REPEAT + ONE + extra, SUITES)

    def test_kani_accounts_for_each_invocation_before_resetting(self):
        # Every case has the right aggregate counts and one summary per batch.
        for log in [PLAIN + ONE + TWO + REPEAT + REPEAT,
                    PLAIN + TWO + REPEAT + REPEAT + ONE,
                    PLAIN + REPEAT + ONE + REPEAT + TWO,
                    PLAIN + REPEAT + TWO + REPEAT + ONE.rstrip() + " incomplete\n"]:
            with self.subTest(log=log), self.assertRaisesRegex(ValueError, "Kani summaries"):
                compare("kani", log, SUITES)

    def test_kani_requires_distinct_invocations_for_repeated_properties(self):
        with self.assertRaisesRegex(ValueError, "duplicate harness"):
            compare("kani", PLAIN + ONE + REPEAT + REPEAT + TWO, SUITES)

    def test_kani_accepts_progress_between_checks(self):
        with redirect_stdout(StringIO()):
            compare("kani", REPEAT + ONE + "Running verifier\n" + PLAIN +
                    "VERIFICATION:- SUCCESSFUL\n" + REPEAT + TWO.rstrip(), SUITES)

    def test_kani_accepts_multiple_runs_and_summaries(self):
        with redirect_stdout(StringIO()) as output:
            compare("kani", PLAIN + REPEAT + TWO + REPEAT + ONE, SUITES)
        self.assertIn("2 harnesses across 3 executions", output.getvalue())

    def test_kani_rejects_missing_or_duplicate_harnesses(self):
        for log in [PLAIN + REPEAT, PLAIN + 3 * REPEAT, 2 * PLAIN + REPEAT]:
            with self.subTest(log=log), self.assertRaisesRegex(ValueError, "Missing"):
                compare("kani", log + TWO + ONE, SUITES)

    def test_kani_rejects_missing_or_mismatched_totals(self):
        for summary in ["", TWO, TWO + TWO, TWO.replace("2 successfully", "1 successfully") + ONE,
                        TWO + ONE.replace("0 failures", "1 failures")]:
            with self.subTest(summary=summary), self.assertRaisesRegex(ValueError, "Kani summaries"):
                compare("kani", PLAIN + 2 * REPEAT + summary, SUITES)


if __name__ == "__main__":
    unittest.main()
