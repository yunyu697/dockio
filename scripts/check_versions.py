#!/usr/bin/env python3
"""校验版本号写过的每一处都一致，且符合 docs/versioning.md 的规则。

三处清单：src-tauri/Cargo.toml、package.json、src-tauri/tauri.conf.json；
外加 Cargo.lock 中本包 dockio 的版本，共 4 处。
不一致或不合规时退出码为 1。
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from version import VersionError, parse  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
LOCK_CRATES = ("dockio",)


def read_cargo_version() -> str:
    text = (ROOT / "src-tauri" / "Cargo.toml").read_text(encoding="utf-8")
    m = re.search(r'^version\s*=\s*"([^"]+)"', text, re.M)
    if not m:
        raise SystemExit("Cargo.toml 里没有 version 字段")
    return m.group(1)


def read_json_version(rel: str) -> str:
    return json.loads((ROOT / rel).read_text(encoding="utf-8"))["version"]


def lock_versions(text: str) -> dict[str, str]:
    found: dict[str, str] = {}
    for name in LOCK_CRATES:
        block = re.search(
            rf'\[\[package\]\]\s*\nname = "{re.escape(name)}"\s*\nversion = "([^"]*)"',
            text,
        )
        if block:
            found[name] = block.group(1)
    return found


def collect() -> dict[str, str]:
    sources: dict[str, str] = {
        "Cargo.toml": read_cargo_version(),
        "package.json": read_json_version("package.json"),
        "tauri.conf.json": read_json_version("src-tauri/tauri.conf.json"),
    }
    lock_path = ROOT / "src-tauri" / "Cargo.lock"
    if lock_path.is_file():
        lock = lock_versions(lock_path.read_text(encoding="utf-8"))
        for name in LOCK_CRATES:
            sources[f"Cargo.lock {name}"] = lock.get(name, "（找不到这个包）")
    return sources


def main() -> int:
    sources = collect()
    values = set(sources.values())

    if len(values) != 1:
        print("版本号不一致：", file=sys.stderr)
        for key, value in sources.items():
            print(f"  {key}: {value}", file=sys.stderr)
        return 1

    raw = values.pop()
    try:
        parsed = parse(raw)
    except VersionError as exc:
        print(f"不合规：{exc}", file=sys.stderr)
        return 1

    print(f"OK v{parsed}（{len(sources)} 处一致；MINOR/PATCH 均在 0–10）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
