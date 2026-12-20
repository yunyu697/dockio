#!/usr/bin/env python3
"""保留最新两个版本的本地安装包，旧版本永久删除（不经过回收站）。

扫描 ``src-tauri/target/release/bundle`` 下的 NSIS 安装包（兼容历史 MSI 残留），
从文件名解析版本号（如 ``Dockio_1.0.0-RC1_x64-setup.exe``），按版本排序后只保留
最新 ``--keep`` 个版本；更早版本的安装包直接 ``unlink`` 删除，不送回收站。

无法解析版本号或版本不合规的文件一律保留并告警，避免误删。

用法：
  python scripts/cleanup_bundles.py              # 清理并打印保留清单
  python scripts/cleanup_bundles.py --dry-run    # 只列出将删除的文件，不删
  python scripts/cleanup_bundles.py --keep 3     # 保留最新 3 个版本
"""
from __future__ import annotations

import argparse
import os
import re
import sys
from dataclasses import dataclass
from pathlib import Path

from version import Version, VersionError, parse

ROOT = Path(__file__).resolve().parent.parent


def resolve_bundle_dir() -> Path:
    """跟 `CARGO_TARGET_DIR` 走：本机把 target 挪到 D 盘时别再指向仓库内的空目录。"""
    target = os.environ.get("CARGO_TARGET_DIR")
    base = Path(target).expanduser() if target else ROOT / "src-tauri" / "target"
    return base / "release" / "bundle"


DEFAULT_KEEP = 2
INSTALLER_SUFFIXES = {".msi", ".exe"}

# Dockio_1.0.0-Alpha1_x64-setup.exe（历史残留的 .msi 同样按版本归类）
NAME_RE = re.compile(r"^(?P<product>.+)_(?P<ver>[^_]+)_x64")


@dataclass
class Bundle:
    path: Path
    version: Version


def collect(bundle_dir: Path) -> tuple[list[Bundle], list[Path]]:
    """返回 (可识别版本的安装包, 无法识别而保留的文件)。"""
    bundles: list[Bundle] = []
    retained_unknown: list[Path] = []
    if not bundle_dir.exists():
        return bundles, retained_unknown

    for file in sorted(bundle_dir.rglob("*")):
        if not file.is_file() or file.suffix.lower() not in INSTALLER_SUFFIXES:
            continue
        match = NAME_RE.match(file.stem)
        if not match:
            print(f"WARN 无法解析文件名版本，保留: {file.name}")
            retained_unknown.append(file)
            continue
        try:
            version = parse(match.group("ver"))
        except VersionError:
            print(f"WARN 版本不合规，保留: {file.name}")
            retained_unknown.append(file)
            continue
        bundles.append(Bundle(file, version))

    return bundles, retained_unknown


def cleanup(
    bundle_dir: Path | None = None, keep: int = DEFAULT_KEEP, dry_run: bool = False
) -> tuple[list[Path], list[Path]]:
    """保留最新 ``keep`` 个版本。返回 (保留的文件, 已删除的文件)。"""
    if bundle_dir is None:
        bundle_dir = resolve_bundle_dir()
    bundles, _unknown = collect(bundle_dir)

    by_version: dict[str, list[Bundle]] = {}
    for bundle in bundles:
        by_version.setdefault(str(bundle.version), []).append(bundle)

    ordered = sorted(by_version, key=lambda v: by_version[v][0].version.sort_key())
    keep_versions = set(ordered[-keep:]) if len(ordered) > keep else set(ordered)

    kept: list[Path] = []
    deleted: list[Path] = []
    for version, items in by_version.items():
        for bundle in items:
            if version in keep_versions:
                kept.append(bundle.path)
            elif dry_run:
                deleted.append(bundle.path)
            else:
                # 永久删除：直接解除目录项链接，不进入回收站。
                bundle.path.unlink()
                deleted.append(bundle.path)

    return sorted(kept), sorted(deleted)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="保留最新两个版本的安装包")
    ap.add_argument("--keep", type=int, default=DEFAULT_KEEP, help="保留的版本数")
    ap.add_argument("--dry-run", action="store_true", help="只列出将删除的文件")
    args = ap.parse_args(argv)

    target = resolve_bundle_dir()
    if not target.exists():
        print(f"bundle 目录不存在，无需清理：{target}")
        return 0

    kept, deleted = cleanup(target, args.keep, args.dry_run)

    action = "将删除" if args.dry_run else "已永久删除"
    for path in deleted:
        print(f"{action}: {path}")

    print(f"\n保留 {len(kept)} 个安装包（最新 {args.keep} 个版本）:")
    for path in kept:
        print(f"  {path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
