#!/usr/bin/env python3
"""Dockio 版本号工具：校验格式、按进位规则推算下一版（与 Portio 同一套）。

规则来源：docs/versioning.md
vMAJOR.MINOR.PATCH[-AlphaN|-BetaN|-RCN]
MINOR 与 PATCH 取值 0–10，超过 10 向高位进位。
预发布计数取值 1–9，满 9 进位到下一个 PATCH（10 会在 semver 里排到 9 前面）。
预发布阶段统一写作 Alpha / Beta / RC（首字母大写），字符串排序 Alpha < Beta < RC。

本脚本只做计算与校验，不读写清单文件；写入三处由 set_version.py 负责。
`channel` 子命令把版本号映射到更新通道（alpha / beta / rc / stable），
发布脚本与客户端都用这一个口径判断"这个包该发到哪条通道"。

用法：
  python scripts/version.py check 1.0.10
  python scripts/version.py next 1.0.10 patch            -> 1.1.0
  python scripts/version.py next 1.10.10 patch            -> 2.0.0
  python scripts/version.py next 1.2.3 stage Alpha       -> 1.2.3-Alpha1
  python scripts/version.py next 1.2.3-Alpha9 stage Alpha -> 1.2.4-Alpha1
  python scripts/version.py next 1.2.3-Alpha3 stage Beta -> 1.2.3-Beta1
  python scripts/version.py next 1.2.3-Beta2 stage RC    -> 1.2.3-RC1
  python scripts/version.py next 1.2.3-RC1 final         -> 1.2.3
  python scripts/version.py channel 1.2.3-Alpha3         -> alpha
  python scripts/version.py cmp 1.2.3-Alpha3 1.2.3       -> lt
"""
from __future__ import annotations

import re
import sys

MAX_DIGIT = 10      # minor / patch 取值 0..10，不得出现 11
# 预发布计数 1..9。上限取 9 而不是 10 是更新器的硬约束：semver 的前导标识符
# 含字母时按 ASCII 逐字比，"Alpha10" < "Alpha9"，两位数的计数会让新版本比旧
# 版本"小"，客户端就不提示升级。计数到 9 满位后进位到下一个 patch。
MAX_COUNT = 9       # 预发布计数 1..9
STAGES = ("Alpha", "Beta", "RC")
# 输入容忍小写，输出一律规整成 Alpha / Beta / RC
_STAGE_ALIAS = {"alpha": "Alpha", "beta": "Beta", "rc": "RC"}
# 阶段到更新通道：正式版走 stable，与前缀同名的预发布各走自己的通道。
STAGE_CHANNEL = {"Alpha": "alpha", "Beta": "beta", "RC": "rc", None: "stable"}

VERSION_RE = re.compile(r"^v?(\d+)\.(\d+)\.(\d+)(?:-([A-Za-z]+)(\d+))?$")


class VersionError(ValueError):
    """版本号不合规。"""


class Version:
    __slots__ = ("major", "minor", "patch", "stage", "count")

    def __init__(
        self,
        major: int,
        minor: int,
        patch: int,
        stage: str | None = None,
        count: int = 0,
    ) -> None:
        self.major = major
        self.minor = minor
        self.patch = patch
        self.stage = stage
        self.count = count

    def __str__(self) -> str:
        base = f"{self.major}.{self.minor}.{self.patch}"
        return f"{base}-{self.stage}{self.count}" if self.stage else base

    # Sort key: Alpha < Beta < RC < Final, then prerelease count.
    def sort_key(self) -> tuple:
        stage_rank = {"Alpha": 0, "Beta": 1, "RC": 2, None: 3}
        return (self.major, self.minor, self.patch, stage_rank[self.stage], self.count)

    def channel(self) -> str:
        """更新通道名：alpha / beta / rc / stable。"""
        return STAGE_CHANNEL[self.stage]


def compare(a: Version, b: Version) -> int:
    """按更新器的排序口径比两个版本：a 小返回 -1、相等 0、a 大返回 1。

    这个比较是「要不要覆盖 test 清单」的唯一依据：只有比现存清单新的版本才允许
    写进去，比它旧的（补发、重发历史版本）一律不动，免得把测试版用户推回旧包。
    """
    ka, kb = a.sort_key(), b.sort_key()
    return (ka > kb) - (ka < kb)


def parse(text: str) -> Version:
    """解析并校验版本号；容忍前缀 v，小写阶段规整为大写。"""
    m = VERSION_RE.match(text.strip())
    if not m:
        raise VersionError(
            f"格式不对：{text!r}，应为 v1.0.0 / v1.0.0-Alpha1 / v1.0.0-RC1"
        )
    major, minor, patch = (int(m.group(i)) for i in (1, 2, 3))
    stage_raw, count_raw = m.group(4), m.group(5)
    stage = _STAGE_ALIAS.get(stage_raw.lower()) if stage_raw else None
    if stage_raw and stage is None:
        raise VersionError(f"未知阶段 {stage_raw!r}，只能是 Alpha、Beta 或 RC")
    count = int(count_raw) if count_raw else 0

    if not 0 <= minor <= MAX_DIGIT or not 0 <= patch <= MAX_DIGIT:
        raise VersionError(
            f"MINOR/PATCH 必须在 0–{MAX_DIGIT} 之间，当前 {text!r}；超过就该进位了"
        )
    if stage and not 1 <= count <= MAX_COUNT:
        raise VersionError(f"预发布计数必须在 1–{MAX_COUNT} 之间，当前 {count}")

    return Version(major, minor, patch, stage, count)


def bump_patch(v: Version) -> Version:
    patch = v.patch + 1
    minor, major = v.minor, v.major
    if patch > MAX_DIGIT:
        patch, minor = 0, minor + 1
        if minor > MAX_DIGIT:
            minor, major = 0, major + 1
    return Version(major, minor, patch)


def bump_minor(v: Version) -> Version:
    minor, major = v.minor + 1, v.major
    if minor > MAX_DIGIT:
        minor, major = 0, major + 1
    return Version(major, minor, 0)


def next_version(v: Version, kind: str, stage: str | None = None) -> Version:
    if kind == "patch":
        return bump_patch(v)
    if kind == "minor":
        return bump_minor(v)
    if kind == "major":
        return Version(v.major + 1, 0, 0)
    if kind == "final":
        if v.stage is None:
            raise VersionError(f"{v} 已经是正式版")
        return Version(v.major, v.minor, v.patch)
    if kind == "stage":
        target = _STAGE_ALIAS.get((stage or "").lower())
        if target is None:
            raise VersionError(f"阶段只能是 Alpha、Beta 或 RC，收到 {stage!r}")

        # 正式版进入预发布阶段，从计数 1 开始。
        if v.stage is None:
            return Version(v.major, v.minor, v.patch, target, 1)

        # 同一阶段：计数 +1；做满 10 次进位到下一 patch，重新从 1 起。
        if v.stage == target:
            count = v.count + 1
            if count > MAX_COUNT:
                carried = bump_patch(v)
                return Version(carried.major, carried.minor, carried.patch, target, 1)
            return Version(v.major, v.minor, v.patch, target, count)

        # 阶段只能往前走，禁止退回。
        if STAGES.index(target) < STAGES.index(v.stage):
            raise VersionError(f"不能从 {v.stage} 退回 {target}")
        return Version(v.major, v.minor, v.patch, target, 1)

    raise VersionError(f"未知动作：{kind!r}")


def main(argv: list[str]) -> int:
    if len(argv) < 2:
        print(__doc__)
        return 2
    cmd = argv[1]
    try:
        if cmd == "check":
            if len(argv) != 3:
                print("用法：check <version>")
                return 2
            print(f"OK v{parse(argv[2])}")
            return 0
        if cmd == "next":
            if len(argv) < 4:
                print("用法：next <version> <patch|minor|major|stage|final> [Alpha|Beta|RC]")
                return 2
            target = argv[4] if len(argv) > 4 else None
            result = next_version(parse(argv[2]), argv[3], target)
            print(result)
            return 0
        if cmd == "channel":
            if len(argv) != 3:
                print("用法：channel <version>")
                return 2
            print(parse(argv[2]).channel())
            return 0
        if cmd == "cmp":
            if len(argv) != 4:
                print("用法：cmp <a> <b>  → 打印 lt / eq / gt（a 相对 b）")
                return 2
            rel = compare(parse(argv[2]), parse(argv[3]))
            print({-1: "lt", 0: "eq", 1: "gt"}[rel])
            return 0
    except VersionError as exc:
        print(f"错误：{exc}", file=sys.stderr)
        return 1
    print(f"未知命令：{cmd}", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
