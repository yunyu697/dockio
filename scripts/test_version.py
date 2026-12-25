#!/usr/bin/env python3
"""version.py 规则单测：进位、封顶进位、阶段单向、大小写、v 前缀。"""
from __future__ import annotations

import unittest

from version import VersionError, bump_minor, bump_patch, compare, next_version, parse


def nxt(text: str, kind: str, stage: str | None = None) -> str:
    return str(next_version(parse(text), kind, stage))


class TestParse(unittest.TestCase):
    def test_parse_final(self):
        v = parse("1.0.0")
        self.assertEqual((v.major, v.minor, v.patch), (1, 0, 0))
        self.assertIsNone(v.stage)

    def test_parse_alpha_beta_rc(self):
        self.assertEqual(str(parse("1.0.0-Alpha1")), "1.0.0-Alpha1")
        self.assertEqual(str(parse("1.0.0-Beta1")), "1.0.0-Beta1")
        self.assertEqual(str(parse("1.0.0-RC3")), "1.0.0-RC3")

    def test_v_prefix_is_accepted(self):
        self.assertEqual(str(parse("v1.0.0-Alpha1")), "1.0.0-Alpha1")

    def test_lowercase_stage_is_normalized(self):
        self.assertEqual(str(parse("1.0.0-alpha1")), "1.0.0-Alpha1")
        self.assertEqual(str(parse("1.0.0-beta2")), "1.0.0-Beta2")
        self.assertEqual(str(parse("1.0.0-rc2")), "1.0.0-RC2")

    def test_unknown_stage_rejected(self):
        with self.assertRaises(VersionError):
            parse("1.0.0-gamma1")

    def test_minor_11_rejected(self):
        with self.assertRaises(VersionError):
            parse("1.11.0")

    def test_patch_11_rejected(self):
        with self.assertRaises(VersionError):
            parse("1.0.11")

    def test_count_out_of_range_rejected(self):
        with self.assertRaises(VersionError):
            parse("1.0.0-Alpha0")
        with self.assertRaises(VersionError):
            parse("1.0.0-RC10")

    def test_double_digit_count_rejected(self):
        # semver 里 Alpha10 < Alpha9，两位计数会让更新器判不出新版本。
        with self.assertRaises(VersionError):
            parse("1.0.0-Alpha10")


class TestCarry(unittest.TestCase):
    def test_patch_bump_normal(self):
        self.assertEqual(str(bump_patch(parse("1.2.9"))), "1.2.10")

    def test_patch_carry_to_minor(self):
        self.assertEqual(str(bump_patch(parse("1.2.10"))), "1.3.0")

    def test_minor_bump_normal(self):
        self.assertEqual(str(bump_minor(parse("1.9.3"))), "1.10.0")

    def test_minor_carry_to_major(self):
        self.assertEqual(str(bump_minor(parse("1.10.3"))), "2.0.0")

    def test_major_bump(self):
        self.assertEqual(nxt("1.10.10", "major"), "2.0.0")

    def test_bump_strips_prerelease(self):
        self.assertEqual(nxt("1.0.0-Alpha3", "patch"), "1.0.1")


class TestStage(unittest.TestCase):
    def test_final_to_alpha1(self):
        self.assertEqual(nxt("1.2.3", "stage", "Alpha"), "1.2.3-Alpha1")

    def test_alpha_to_beta1(self):
        self.assertEqual(nxt("1.2.3-Alpha2", "stage", "Beta"), "1.2.3-Beta1")

    def test_alpha_to_rc1(self):
        self.assertEqual(nxt("1.2.3-Alpha2", "stage", "RC"), "1.2.3-RC1")

    def test_beta_to_rc1(self):
        self.assertEqual(nxt("1.2.3-Beta2", "stage", "RC"), "1.2.3-RC1")

    def test_beta_count_increment(self):
        self.assertEqual(nxt("1.2.3-Beta1", "stage", "Beta"), "1.2.3-Beta2")

    def test_beta_count_carries_to_next_patch(self):
        self.assertEqual(nxt("1.2.3-Beta9", "stage", "Beta"), "1.2.4-Beta1")

    def test_alpha_count_increment(self):
        self.assertEqual(nxt("1.2.3-Alpha2", "stage", "Alpha"), "1.2.3-Alpha3")

    def test_alpha_count_carries_to_next_patch(self):
        self.assertEqual(nxt("1.2.3-Alpha9", "stage", "Alpha"), "1.2.4-Alpha1")

    def test_rc_count_increment(self):
        self.assertEqual(nxt("1.2.3-RC1", "stage", "RC"), "1.2.3-RC2")

    def test_rc_count_carries_to_next_patch(self):
        self.assertEqual(nxt("1.2.3-RC9", "stage", "RC"), "1.2.4-RC1")

    def test_rc_to_alpha_rejected(self):
        with self.assertRaises(VersionError):
            nxt("1.2.3-RC1", "stage", "Alpha")

    def test_rc_to_beta_rejected(self):
        with self.assertRaises(VersionError):
            nxt("1.2.3-RC1", "stage", "Beta")

    def test_rc_to_final(self):
        self.assertEqual(nxt("1.2.3-RC3", "final"), "1.2.3")

    def test_final_already_final(self):
        with self.assertRaises(VersionError):
            nxt("1.2.3", "final")


class TestChannel(unittest.TestCase):
    def test_channel_per_stage(self):
        self.assertEqual(parse("1.2.3-Alpha4").channel(), "alpha")
        self.assertEqual(parse("1.2.3-Beta2").channel(), "beta")
        self.assertEqual(parse("1.2.3-RC1").channel(), "rc")
        self.assertEqual(parse("1.2.3").channel(), "stable")

    def test_sort_order_alpha_beta_rc_final(self):
        order = ["1.2.3-Alpha9", "1.2.3-Beta1", "1.2.3-RC1", "1.2.3"]
        keys = [parse(v).sort_key() for v in order]
        self.assertEqual(keys, sorted(keys))


class TestCompare(unittest.TestCase):
    """cmp 是「要不要覆盖 test 清单」的唯一依据，错了就会把测试版用户推回旧包。"""

    def test_final_is_greater_than_its_own_prerelease(self):
        self.assertEqual(compare(parse("1.5.0"), parse("1.5.0-Alpha7")), 1)
        self.assertEqual(compare(parse("1.5.0-Alpha7"), parse("1.5.0")), -1)

    def test_major_bump_beats_newer_prerelease(self):
        self.assertEqual(compare(parse("2.0.0"), parse("1.5.0-Alpha7")), 1)

    def test_same_version_is_equal(self):
        self.assertEqual(compare(parse("2.0.0"), parse("2.0.0")), 0)

    def test_reposting_an_older_build_is_not_newer(self):
        self.assertEqual(compare(parse("1.5.0-Alpha6"), parse("1.5.0-Alpha7")), -1)

    def test_prerelease_count_is_compared(self):
        self.assertEqual(compare(parse("1.2.3-Alpha2"), parse("1.2.3-Alpha9")), -1)


if __name__ == "__main__":
    unittest.main()
