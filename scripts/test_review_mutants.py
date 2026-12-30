"""Regression checks for the runtime mutation review gate."""

from pathlib import Path
import re
import tomllib
import unittest

from review_mutants import REVIEWED, review

root = Path(__file__).resolve().parents[1]
source = (root / "src/runtime.rs").read_text()
config = (root / ".cargo/mutants.toml").read_text()


class ReviewTests(unittest.TestCase):
    def test_exact_filters(self):
        review(source, config)
        filters = tomllib.loads(config)["exclude_re"]
        self.assertEqual(len(set(filters)), 10)
        for pattern, name in zip(filters, REVIEWED, strict=True):
            target = "src/runtime.rs:" + name
            self.assertRegex(target, pattern)
            for other in ("x" + target, target + "x", target.replace(".rs", "Xrs"),
                          target.replace("364:48", "364:35"), target.replace("delete", "alter")):
                if other != target:
                    self.assertIsNone(re.search(pattern, other))

    def test_reject_source_drift(self):
        for old, new in [("let (s, source)", "\nlet (s, source)"),
                         ("self.next_id + 1", "self.next_id"),
                         ("b.copy_within(source, dst.start)", "()"),
                         ("*out = get(byte)?", "*out = 0"),
                         ("value & mask(width)", "value ^ mask(width)"),
                         ("64u32.saturating_sub(w)", "w")]:
            with self.subTest(old=old), self.assertRaisesRegex(ValueError, "memory"):
                review(source.replace(old, new), config)

    def test_reject_filter_drift(self):
        for changed in [config.replace("364:48", "364:35"), config.replace("^src/", ".*"),
                        config.replace("$'", "'"), config + "exclude_globs = ['**']\n", ""]:
            with self.subTest(changed=changed), self.assertRaisesRegex(ValueError, "settings"):
                review(source, changed)


if __name__ == "__main__":
    unittest.main()
