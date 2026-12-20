"""把选定的候选 SVG 铺成 Tauri 需要的整套图标。

先用 scripts/render_icons.py 逐尺寸栅格化（每个尺寸单独渲染，不是缩放），再把
产物分装到 src-tauri/icons/：Windows 的 ico、通用 png、托盘 16/20/24/32、以及
`tauri icon` 生成的那批 Square*/StoreLogo 尺寸。

    python scripts/make_icons.py --candidate candidate-a-toolbox
"""

from __future__ import annotations

import argparse
import os
import subprocess
import sys

from PIL import Image

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC_PNG = os.path.join(ROOT, "assets", "icons-src", "png")
ICONS = os.path.join(ROOT, "src-tauri", "icons")

# Tauri / Windows 实际会去取的尺寸，包含 ico 的 7 档与 Square* 资产。
SIZES = [16, 20, 24, 30, 32, 44, 48, 64, 71, 89, 107, 128, 142, 150, 256, 284, 310, 512, 1024]

PNG_TARGETS = {
    "32x32.png": 32,
    "64x64.png": 64,
    "128x128.png": 128,
    "128x128@2x.png": 256,
    "icon.png": 512,
    "tray-16.png": 16,
    "tray-20.png": 20,
    "tray-24.png": 24,
    "tray-32.png": 32,
    "Square30x30Logo.png": 30,
    "Square44x44Logo.png": 44,
    "Square71x71Logo.png": 71,
    "Square89x89Logo.png": 89,
    "Square107x107Logo.png": 107,
    "Square142x142Logo.png": 142,
    "Square150x150Logo.png": 150,
    "Square284x284Logo.png": 284,
    "Square310x310Logo.png": 310,
}

ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]


def write_ico(path: str, images: list[tuple[int, str]]) -> None:
    """手写 ICO 容器，让每一档都塞进该尺寸自己的渲染结果。

    Pillow 的 ico 存盘是按基准图重采样，16px 会糊一层；任务栏和小图标列表用的
    恰恰就是 16/24/32 这几档，所以这里直接拼 PNG 帧。
    """
    import struct

    blobs: list[tuple[int, bytes]] = []
    for size, png_path in images:
        with open(png_path, "rb") as fh:
            blobs.append((size, fh.read()))

    header = struct.pack("<HHH", 0, 1, len(blobs))
    offset = 6 + 16 * len(blobs)
    entries, data = b"", b""
    for size, blob in blobs:
        dim = 0 if size >= 256 else size
        entries += struct.pack(
            "<BBBBHHII", dim, dim, 0, 0, 1, 32, len(blob), offset + len(data)
        )
        data += blob
    with open(path, "wb") as fh:
        fh.write(header + entries + data)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--candidate", default="candidate-a-toolbox")
    ap.add_argument(
        "--small",
        default="",
        help="≤24px 单独用的提示版候选（同一构图、格子放大、描边加粗）",
    )
    ap.add_argument("--skip-render", action="store_true")
    args = ap.parse_args()

    if not args.skip_render:
        subprocess.run(
            [sys.executable, os.path.join(ROOT, "scripts", "render_icons.py")]
            + [str(s) for s in SIZES],
            check=True,
            cwd=ROOT,
        )

    def png_path(size: int) -> str:
        # 16/20/24 是系统托盘与任务栏 100% 缩放下真实取的档位，用提示版；
        # 其余档位用原图，两者构图一致，只是格子与描边尺寸不同。
        stem = args.small if args.small and size <= 24 else args.candidate
        return os.path.join(SRC_PNG, "%s-%d.png" % (stem, size))

    def load(size: int) -> Image.Image:
        path = png_path(size)
        if not os.path.exists(path):
            raise SystemExit("缺少渲染产物：%s" % path)
        return Image.open(path).convert("RGBA")

    for name, size in PNG_TARGETS.items():
        load(size).save(os.path.join(ICONS, name), "PNG")

    write_ico(
        os.path.join(ICONS, "icon.ico"),
        [(s, png_path(s)) for s in ICO_SIZES],
    )

    print("icon.ico %d B" % os.path.getsize(os.path.join(ICONS, "icon.ico")))
    for name in PNG_TARGETS:
        print("%-24s %6d B" % (name, os.path.getsize(os.path.join(ICONS, name))))


if __name__ == "__main__":
    main()
