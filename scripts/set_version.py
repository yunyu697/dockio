#!/usr/bin/env python3
"""把同一个版本号写进清单文件，避免手工改漏（与 Portio 同一套分工）。

规则见 docs/versioning.md：每完成一个交付单元，预发布位进一位；
Alpha 满 10 进到下一个 patch 重新从 1 开始，RC 同理；转正去掉后缀。

用法：
  python scripts/set_version.py 1.0.0-Alpha3
  python scripts/set_version.py 1.0.5-RC1
  python scripts/set_version.py 1.0.6
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

from version import VersionError, parse  # noqa: E402

# 三处写版本号的清单：(路径, 匹配版本字段的正则)
TARGETS = (
    (ROOT / "src-tauri" / "Cargo.toml", re.compile(r'(?m)^version = "[^"]*"$')),
    (ROOT / "package.json", re.compile(r'(?m)^(\s*)"version": "[^"]*",$')),
    (ROOT / "src-tauri" / "tauri.conf.json", re.compile(r'(?m)^(\s*)"version": "[^"]*",$')),
)

# Cargo.lock 里本包的版本；lock 是构建时才刷新，进位后不构建它就停在上一版，
# 这里直接写，避免下次 `cargo build --locked` 当场红。
LOCK = ROOT / "src-tauri" / "Cargo.lock"
LOCK_CRATES = ("dockio",)


def lock_pattern(name: str) -> re.Pattern[str]:
    return re.compile(rf'(?m)^(name = "{re.escape(name)}"\nversion = )"[^"]*"')


def patch(text: str, pattern: re.Pattern[str], version: str) -> str:
    if not pattern.search(text):
        raise SystemExit(f"没找到版本字段：{pattern.pattern}")
    if pattern.groups:
        return pattern.sub(lambda m: f'{m.group(1)}"version": "{version}",', text)
    return pattern.sub(f'version = "{version}"', text)


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        print(__doc__)
        return 2

    version = argv[1].lstrip("v").strip()
    # 借 version.py 的校验器兜底，避免写进不合规的号。
    try:
        parse(version)
    except VersionError as exc:
        print(f"错误：{exc}", file=sys.stderr)
        return 1

    changed: list[str] = []
    for path, pattern in TARGETS:
        text = path.read_text(encoding="utf-8")
        new = patch(text, pattern, version)
        if new != text:
            path.write_text(new, encoding="utf-8")
            changed.append(path.relative_to(ROOT).as_posix())

    missing_lock: list[str] = []
    if LOCK.is_file():
        text = LOCK.read_text(encoding="utf-8")
        out = text
        for name in LOCK_CRATES:
            pat = lock_pattern(name)
            if not pat.search(out):
                missing_lock.append(name)
                continue
            out = pat.sub(lambda m: f'{m.group(1)}"{version}"', out)
        if out != text:
            LOCK.write_text(out, encoding="utf-8")
            changed.append("src-tauri/Cargo.lock")

    if changed:
        print(f"v{version} 已写入：" + "、".join(changed))
    else:
        print(f"v{version} 无需改动")
    if missing_lock:
        # lock 与工作区对不上时只提醒、不中断：下一步 cargo build 会补齐。
        print("  注意：Cargo.lock 里没找到这些包，跳过：" + "、".join(missing_lock))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
