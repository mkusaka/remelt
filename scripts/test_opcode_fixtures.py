"""Offline unit tests for opcode inventory and comparison failures."""

import unittest

if __package__:
    from . import opcode_fixtures as check
else:
    import opcode_fixtures as check


class OpcodeFixtures(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.markdown = check.TABLE.read_text()
        cls.rows = check.inventory(cls.markdown)
        cls.source = check.CONTRACT.read_text()

    def test_current_inventory(self):
        cases = check.fixtures(self.source, self.rows)
        self.assertEqual(len(cases), 60)
        self.assertEqual(len(self.rows.keys() - cases.keys()), 5)
        self.assertEqual(cases["load"], cases["getelementptr"])
        self.assertEqual(check.inventory(self.markdown.replace("\n", "\r\n")), self.rows)

    def test_inventory_drift(self):
        row = "| 1 | `ret` | subset | term |"
        for replacement in ["", row + "\n" + row, row.replace("1", "4"),
                            row.replace("subset", "reject"), row.replace("term", "other")]:
            with self.subTest(replacement=replacement), self.assertRaises(ValueError):
                check.inventory(self.markdown.replace(row, replacement))

    def test_missing_duplicate_or_unexpected_fixture(self):
        for old, new in [
            ('"load" | ', ""),
            ('"load" | ', '"store" | '),
            ('"load" | ', '"unknown" | '),
            ('"load" | ', '"catchret" | '),
            ('"catchret" =>', '"cleanupret" =>'),
            ('"catchret" =>', '"ret" =>'),
            ('"ret" => (', '"ret" => build_fixture('),
            ('"ret i8 42", 42', '"ret i8 42", 256'),
            ('"ret i8 42", 42', '"br label %exit", 42'),
        ]:
            with self.subTest(change=new), self.assertRaises(ValueError):
                check.fixtures(self.source.replace(old, new, 1), self.rows)

    def test_missing_rejection_arm(self):
        changed = "\n".join(line for line in self.source.splitlines()
                            if not line.strip().startswith('"catchret" =>'))
        with self.assertRaisesRegex(ValueError, "missing fixtures"):
            check.fixtures(changed, self.rows)

    def test_incomplete_wrong_or_reordered_output(self):
        cases = {"a": ("", 1), "b": ("", 2)}
        for output in ["", "a 1\n", "a 1\nb 2\nc 3", "a 1\nb 3", "b 2\na 1", "a 1\na 1"]:
            with self.subTest(output=output), self.assertRaises(ValueError):
                check.compare("test", output, cases)


if __name__ == "__main__":
    unittest.main()
