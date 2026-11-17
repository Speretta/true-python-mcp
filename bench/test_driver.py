#!/usr/bin/env python3
"""Unit tests for the benchmark driver's parsers.

Run from the repository root:

    python3 -m unittest discover -s bench -p 'test_*.py'
"""

import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import driver  # noqa: E402


class FindRevisionTest(unittest.TestCase):
    def test_canonical_b3_token(self):
        self.assertEqual(
            driver.find_revision("path: a.ipynb\nrevision: b3:0123456789abcdef\n"),
            "b3:0123456789abcdef",
        )

    def test_legacy_bare_token_is_still_accepted(self):
        self.assertEqual(
            driver.find_revision("path: a.ipynb\nrevision: 0123456789abcdef\n"),
            "0123456789abcdef",
        )

    def test_token_mid_line(self):
        self.assertEqual(
            driver.find_revision("updated cell 2 · revision: b3:0011223344556677 (next)"),
            "b3:0011223344556677",
        )

    def test_token_at_end_of_string(self):
        # A response without a trailing newline still carries a complete
        # token; an empty lookahead must not read as "a hex character".
        self.assertEqual(
            driver.find_revision("revision: b3:0123456789abcdef"),
            "b3:0123456789abcdef",
        )
        self.assertEqual(
            driver.find_revision("revision: 0123456789abcdef"),
            "0123456789abcdef",
        )

    def test_token_before_a_non_ascii_byte(self):
        self.assertEqual(
            driver.find_revision("revision: b3:0123456789abcdef🙂"),
            "b3:0123456789abcdef",
        )

    def test_seventeen_hex_is_not_a_sixteen_hex_token(self):
        self.assertIsNone(driver.find_revision("revision: b3:0123456789abcdef0\n"))
        self.assertIsNone(driver.find_revision("revision: 0123456789abcdef0\n"))

    def test_foreign_sha256_is_not_a_token(self):
        value = "a" * 64
        self.assertIsNone(driver.find_revision(f"revision: {value}\n"))
        self.assertIsNone(driver.find_revision(f"revision: b3:{value}\n"))

    def test_uppercase_and_short_forms_are_not_tokens(self):
        self.assertIsNone(driver.find_revision("revision: b3:0123456789ABCDEF\n"))
        self.assertIsNone(driver.find_revision("revision: b3:0123456789abcde\n"))
        self.assertIsNone(driver.find_revision("revision: not-a-revision\n"))

    def test_falls_through_to_a_later_valid_marker(self):
        text = "revision: nope\nrevision: b3:fedcba9876543210\n"
        self.assertEqual(driver.find_revision(text), "b3:fedcba9876543210")

    def test_no_marker(self):
        self.assertIsNone(driver.find_revision("no revision here"))


if __name__ == "__main__":
    unittest.main()
