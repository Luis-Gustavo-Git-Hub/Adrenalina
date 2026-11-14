#!/usr/bin/env python3
import unittest

from check_gamescope_abi import compare, maximum, parse_version_sections


class VersionSectionTests(unittest.TestCase):
    def test_reads_requirements_only_from_version_needs(self):
        output = """
Version needs section '.gnu.version_r' contains 2 entries:
  0x0010: Version: 1  File: libc.so.6  Cnt: 1
  0x0020: Name: GLIBC_2.34  Flags: none  Version: 3
Version definition section '.gnu.version_d' contains 1 entry:
  0x0010: Rev: 1  Flags: BASE  Index: 1  Cnt: 1  Name: GLIBC_2.44
"""
        self.assertEqual(
            parse_version_sections(output, "needs"),
            {"GLIBC": {"2.34"}, "GLIBCXX": set()},
        )
        self.assertEqual(
            parse_version_sections(output, "definition"),
            {"GLIBC": {"2.44"}, "GLIBCXX": set()},
        )

    def test_version_comparison_is_numeric(self):
        self.assertEqual(maximum({"2.9", "2.34", "2.44"}), "2.44")
        self.assertEqual(compare({"2.34", "2.44"}, {"2.34", "2.43"}), ["2.44"])


if __name__ == "__main__":
    unittest.main()
