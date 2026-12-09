#!/usr/bin/env python3
"""cleanup_bundles.py 单测：版本排序、保留最新两版、旧版删除、未知文件保留。"""
from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

from cleanup_bundles import cleanup, collect


def touch(dir_: Path, name: str) -> Path:
    path = dir_ / name
    path.write_bytes(b"\0")
    return path


class TestCleanup(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="dockio-bundle-"))
        (self.tmp / "msi").mkdir()
        (self.tmp / "nsis").mkdir()

    def test_keeps_latest_two_versions_and_deletes_old(self) -> None:
        touch(self.tmp / "msi", "Dockio_0.0.1_x64_en-US.msi")
        touch(self.tmp / "nsis", "Dockio_0.0.1_x64-setup.exe")
        touch(self.tmp / "nsis", "Dockio_0.0.2-Alpha1_x64-setup.exe")
        touch(self.tmp / "nsis", "Dockio_0.0.2-RC1_x64-setup.exe")
        touch(self.tmp / "nsis", "Dockio_0.1.0_x64-setup.exe")

        kept, deleted = cleanup(self.tmp, keep=2)

        kept_names = {p.name for p in kept}
        deleted_names = {p.name for p in deleted}
        self.assertEqual(
            kept_names,
            {
                "Dockio_0.0.2-RC1_x64-setup.exe",
                "Dockio_0.1.0_x64-setup.exe",
            },
        )
        self.assertEqual(
            deleted_names,
            {
                "Dockio_0.0.1_x64_en-US.msi",
                "Dockio_0.0.1_x64-setup.exe",
                "Dockio_0.0.2-Alpha1_x64-setup.exe",
            },
        )
        # 旧版本文件确实已从磁盘移除
        self.assertFalse((self.tmp / "nsis" / "Dockio_0.0.1_x64-setup.exe").exists())

    def test_dry_run_does_not_delete(self) -> None:
        touch(self.tmp / "nsis", "Dockio_0.0.1_x64-setup.exe")
        touch(self.tmp / "nsis", "Dockio_0.1.0_x64-setup.exe")

        _kept, deleted = cleanup(self.tmp, keep=1, dry_run=True)
        self.assertEqual(len(deleted), 1)
        self.assertTrue((self.tmp / "nsis" / "Dockio_0.0.1_x64-setup.exe").exists())

    def test_unparseable_file_is_retained(self) -> None:
        weird = touch(self.tmp / "nsis", "random-installer.exe")
        bundles, unknown = collect(self.tmp)
        self.assertEqual(bundles, [])
        self.assertEqual(unknown, [weird])


if __name__ == "__main__":
    unittest.main()
